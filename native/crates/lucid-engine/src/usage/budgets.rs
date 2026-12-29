// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The rate-limit budgets omp records in its `agent.db` (`rateLimits` and `liveBudgets` in
//! `tools/session_metrics.ts`). Read only.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use rusqlite::types::ValueRef;
use rusqlite::{Connection, OpenFlags};
use serde_json::{Value, json};

use super::js;

/// How long an answer stands.
const KEPT: Duration = Duration::from_secs(8);
/// How long a read waits while omp writes.
const BUSY: Duration = Duration::from_secs(1);
const QUERY: &str = "select label, used_fraction as used, status, resets_at as resetsAt
    from usage_history u
    where recorded_at = (select max(recorded_at) from usage_history u2 where u2.label = u.label)
    order by used_fraction desc";

#[derive(Debug)]
pub(crate) struct Budgets {
    db: PathBuf,
    kept: Option<(Instant, Value)>,
}

impl Budgets {
    pub(crate) fn new(db: PathBuf) -> Self {
        Self { db, kept: None }
    }

    /// The budgets, or `null` when there is no database or it cannot be read.
    pub(crate) fn read(&mut self) -> Value {
        if let Some((at, value)) = &self.kept
            && at.elapsed() < KEPT
        {
            return value.clone();
        }
        let value = if self.db.exists() {
            rows(&self.db).map_or(Value::Null, |rows| live(rows, js::now_ms()))
        } else {
            Value::Null
        };
        self.kept = Some((Instant::now(), value.clone()));
        value
    }
}

fn rows(db: &Path) -> rusqlite::Result<Vec<[Value; 4]>> {
    let db = Connection::open_with_flags(
        db,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;
    db.busy_timeout(BUSY)?;
    let mut query = db.prepare(QUERY)?;
    let rows = query.query_map([], |row| {
        let cell = |i| row.get_ref(i).map(value);
        Ok([cell(0)?, cell(1)?, cell(2)?, cell(3)?])
    })?;
    rows.collect()
}

/// A column as `bun:sqlite` hands it to JavaScript.
fn value(cell: ValueRef<'_>) -> Value {
    match cell {
        ValueRef::Integer(n) => Value::from(n),
        ValueRef::Real(n) => Value::from(n),
        ValueRef::Text(t) => Value::from(String::from_utf8_lossy(t).into_owned()),
        ValueRef::Null | ValueRef::Blob(_) => Value::Null,
    }
}

/// `liveBudgets`: rows whose window has not ended yet, one per label, times in milliseconds.
fn live(rows: Vec<[Value; 4]>, now_ms: i64) -> Value {
    #[expect(
        clippy::cast_precision_loss,
        clippy::as_conversions,
        reason = "a time in milliseconds"
    )]
    let now = now_ms as f64;
    let mut seen: Vec<Value> = Vec::new();
    let mut out = Vec::new();
    for [label, used, status, resets] in rows {
        let resets = resets
            .as_f64()
            .map(|r| if r < 1e12 { r * 1000.0 } else { r });
        if resets.is_some_and(|r| r <= now) || seen.contains(&label) {
            continue;
        }
        seen.push(label.clone());
        out.push(json!({ "label": label, "used": used, "status": status, "resetsAt": resets }));
    }
    Value::Array(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::usage::testing::Folder;

    fn row(label: &str, used: f64, resets: Value) -> [Value; 4] {
        [json!(label), json!(used), json!("ok"), resets]
    }

    #[test]
    fn a_window_that_ended_and_a_second_row_of_a_label_are_left_out() {
        let got = live(
            vec![
                row("5h", 1.0, json!(1)),
                row("5h", 0.9, json!(2_000_000_000)),
                row("5h", 0.1, Value::Null),
                row("7d", 0.5, json!(3_000_000_000_000_i64)),
                row("day", 0.2, Value::Null),
            ],
            1_000_000,
        );
        assert_eq!(
            got,
            json!([
                { "label": "5h", "used": 0.9, "status": "ok", "resetsAt": 2e12 },
                { "label": "7d", "used": 0.5, "status": "ok", "resetsAt": 3e12 },
                { "label": "day", "used": 0.2, "status": "ok", "resetsAt": null },
            ])
        );
    }

    #[test]
    fn the_newest_row_of_each_label_is_read_and_the_answer_stands_for_a_while() {
        let dir = Folder::new();
        let path = dir.0.join("agent.db");
        let mut budgets = Budgets::new(path.clone());
        assert_eq!(budgets.read(), Value::Null);
        let db = Connection::open(&path).expect("made");
        db.execute_batch(
            "pragma journal_mode=wal;
             create table usage_history (label text, used_fraction real, status text, resets_at integer, recorded_at integer);
             insert into usage_history values ('a', 0.9, 'old', null, 1), ('a', 0.2, 'new', null, 2), ('b', 0.4, null, null, 1);",
        )
        .expect("filled");
        budgets.kept = None;
        assert_eq!(
            budgets.read(),
            json!([
                { "label": "b", "used": 0.4, "status": null, "resetsAt": null },
                { "label": "a", "used": 0.2, "status": "new", "resetsAt": null },
            ])
        );
        db.execute("delete from usage_history", [])
            .expect("emptied");
        assert_eq!(budgets.read().as_array().map(Vec::len), Some(2), "kept");
    }
}
