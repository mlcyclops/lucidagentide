// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Running this program beside the TypeScript engine on a group that engine owns: before the group changes its owner,
//! or after it was given back. The group compared is `usage`. Off unless asked for.
//!
//! The TypeScript engine owns the group and answers the user, untouched and without waiting. Afterwards a second
//! request goes to it, this program answers the same one, and the two answers are compared. This program runs on copies
//! of the group's files, so it writes nothing that the other engine reads, and its copy of the usage ledger is compared
//! with the real one. A write is never sent twice: only reads are asked again, and no read that starts work.
//!
//! What may differ is listed in [`ALLOWED`]. A difference is named by where it is, never by what is there.

use std::io;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use lucid_base::json;
use serde_json::Value;
use tokio::sync::Semaphore;

use crate::usage::{Config, FILES, Readings, Usage};

/// The parts of an answer that may differ: moments at which each engine made its own. `*` stands for one name or
/// index.
pub const ALLOWED: &[&str] = &[
    "/data/generatedAt",
    "/data/aiLoc/generatedAt",
    "/data/providers/*/observedAt",
    "/data/providers/*/ageMs",
];

/// Differences named in one line.
const NAMED: usize = 10;

/// Where `owner` and `other` differ and no entry of `allowed` covers the place. Numbers are compared as doubles and
/// the order of names does not count, as for a client that reads JSON.
pub fn differences(owner: &Value, other: &Value, allowed: &[&str]) -> Vec<String> {
    let mut found = Vec::new();
    walk(owner, other, &mut String::new(), allowed, &mut found);
    found
}

fn covered(path: &str, allowed: &[&str]) -> bool {
    allowed.iter().any(|pattern| {
        let (mut p, mut q) = (pattern.split('/'), path.split('/'));
        loop {
            match (p.next(), q.next()) {
                (None, None) => return true,
                (Some("*"), Some(_)) => {}
                (Some(a), Some(b)) if a == b => {}
                _ => return false,
            }
        }
    })
}

fn walk(a: &Value, b: &Value, path: &mut String, allowed: &[&str], found: &mut Vec<String>) {
    if covered(path, allowed) {
        return;
    }
    let mut step = |name: &str, a: Option<&Value>, b: Option<&Value>, found: &mut Vec<String>| {
        let end = path.len();
        path.push('/');
        path.push_str(name);
        match (a, b) {
            (Some(a), Some(b)) => walk(a, b, path, allowed, found),
            // There on one side only.
            _ if !covered(path, allowed) => found.push(path.clone()),
            _ => {}
        }
        path.truncate(end);
    };
    match (a, b) {
        (Value::Object(x), Value::Object(y)) => {
            for (name, value) in x {
                step(name, Some(value), y.get(name), found);
            }
            for (name, value) in y.iter().filter(|(name, _)| !x.contains_key(*name)) {
                step(name, None, Some(value), found);
            }
        }
        (Value::Array(x), Value::Array(y)) if x.len() == y.len() => {
            for (i, (a, b)) in x.iter().zip(y).enumerate() {
                step(&i.to_string(), Some(a), Some(b), found);
            }
        }
        (Value::Number(x), Value::Number(y)) if x.as_f64() == y.as_f64() => {}
        (Value::Null, Value::Null) => {}
        (Value::Bool(x), Value::Bool(y)) if x == y => {}
        (Value::String(x), Value::String(y)) if x == y => {}
        _ => found.push(path.clone()),
    }
}

/// How many transcripts both ledgers hold under the same file time with different sums.
fn ledger_differences(real: &[u8], copy: &[u8]) -> usize {
    let (Ok(Value::Object(real)), Ok(Value::Object(copy))) = (
        json::from_slice::<Value>(real),
        json::from_slice::<Value>(copy),
    ) else {
        return 0;
    };
    real.iter()
        .filter(|(path, a)| {
            copy.get(*path).is_some_and(|b| {
                a.get("mtime") == b.get("mtime") && !differences(a, b, &[]).is_empty()
            })
        })
        .count()
}

/// Where a finding goes. It never holds a value of an answer.
pub type Report = Box<dyn Fn(String) + Send + Sync>;

/// This program as the second engine.
pub struct Compare {
    /// The group on the copies.
    config: Config,
    /// Where the real files lie.
    real: PathBuf,
    /// The readings of the reports the owner took.
    meter: Arc<Mutex<Readings>>,
    /// One comparison at a time: they share the copies. A request that finds one running is not compared.
    turn: Semaphore,
    report: Report,
}

impl std::fmt::Debug for Compare {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Compare").finish_non_exhaustive()
    }
}

impl Compare {
    /// Compares the group that `config` describes, on copies of its files in `copies`.
    ///
    /// # Errors
    /// The folder for the copies cannot be made.
    pub fn new(mut config: Config, copies: PathBuf, report: Report) -> io::Result<Self> {
        std::fs::create_dir_all(&copies)?;
        let real = std::mem::replace(&mut config.files, copies);
        Ok(Self {
            config,
            real,
            meter: Arc::default(),
            turn: Semaphore::new(1),
            report,
        })
    }

    /// The group on fresh copies of the files as they are now. `None` while another comparison runs.
    pub(crate) fn second(&self) -> Option<(tokio::sync::SemaphorePermit<'_>, Arc<Usage>)> {
        let turn = self.turn.try_acquire().ok()?;
        for name in FILES {
            let copy = self.config.files.join(name);
            // A file that is not there is not there for the second engine either.
            if std::fs::copy(self.real.join(name), &copy).is_err() {
                let _ = std::fs::remove_file(copy);
            }
        }
        let usage = Usage::with_meter(self.config.clone(), Arc::clone(&self.meter));
        Some((turn, Arc::new(usage)))
    }

    /// The group as far as a decision and a report need it, without touching a file.
    pub(crate) fn peek(&self) -> Usage {
        Usage::with_meter(self.config.clone(), Arc::clone(&self.meter))
    }

    /// Compares one pair of answers, and what each engine has written.
    pub(crate) fn answers(&self, what: &str, status: u16, owner: &[u8], other: &[u8]) {
        let parsed = |body| json::from_slice::<Value>(body).ok();
        let found = match (parsed(owner), parsed(other)) {
            (Some(a), Some(b)) if status == 200 => differences(&a, &b, ALLOWED),
            _ => vec![format!("the reply itself (status {status})")],
        };
        if !found.is_empty() {
            let more = found.len().saturating_sub(NAMED);
            let named = found
                .iter()
                .take(NAMED)
                .map(String::as_str)
                .collect::<Vec<_>>()
                .join(", ");
            let rest = if more > 0 {
                format!(" and {more} more")
            } else {
                String::new()
            };
            (self.report)(format!("compare {what}: differs at {named}{rest}"));
        }
        let [ledger, _] = FILES;
        let read = |folder: &PathBuf| std::fs::read(folder.join(ledger)).unwrap_or_default();
        let entries = ledger_differences(&read(&self.real), &read(&self.config.files));
        if entries > 0 {
            (self.report)(format!(
                "compare {what}: {entries} entries of the usage ledger differ"
            ));
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn a_report_answered_late_through_another_peek_does_not_replace_a_newer_one() {
        let home = std::env::temp_dir().join(format!("lucid-compare-order-{}", std::process::id()));
        let config = Config::new(
            home.clone(),
            home.clone(),
            std::collections::HashMap::default(),
            String::new(),
        );
        let compare = Compare::new(config, home.join("copies"), Box::new(|_| {})).expect("made");
        let report = |used: &str| {
            json!({ "provider": "anthropic", "headers": { "anthropic-ratelimit-unified-5h-utilization": used } })
                .to_string()
        };
        let older = compare.peek();
        let older_in = older.arrived();
        let newer = compare.peek();
        let newer_in = newer.arrived();
        newer.record(report("0.9").as_bytes(), newer_in);
        older.record(report("0.1").as_bytes(), older_in);
        let shown = compare.meter.lock().expect("lock poisoned").shown();
        let _ = std::fs::remove_dir_all(home);
        assert!(shown.contains("90"), "{shown}");
    }

    #[test]
    fn a_planted_difference_is_reported_and_a_listed_one_is_not() {
        let owner = json!({ "ok": true, "data": { "generatedAt": "a", "n": 1, "rows": [{ "x": 1.5, "y": 2 }], "providers": [{ "ageMs": 1 }] } });
        let mut other = owner.clone();
        other["data"]["generatedAt"] = json!("b");
        other["data"]["providers"][0]["ageMs"] = json!(9);
        other["data"]["n"] = json!(1.0);
        assert!(
            differences(&owner, &other, ALLOWED).is_empty(),
            "only what is listed differs"
        );
        other["data"]["rows"][0]["x"] = json!(1.25);
        assert_eq!(differences(&owner, &other, ALLOWED), ["/data/rows/0/x"]);
    }

    #[test]
    fn a_missing_or_extra_part_and_another_kind_are_differences() {
        let a = json!({ "a": 1, "b": [1], "c": null, "d": "1" });
        let b = json!({ "a": 1, "b": [1, 2], "e": 0, "d": 1 });
        assert_eq!(differences(&a, &b, &[]), ["/b", "/c", "/d", "/e"]);
        assert!(
            differences(&a, &b, &["/b", "/c", "/d", "/e"]).is_empty(),
            "all listed"
        );
    }

    #[test]
    fn ledgers_differ_only_where_both_read_the_same_file() {
        let real = json!({ "a": { "mtime": 1, "per": [1] }, "b": { "mtime": 1, "per": [1] }, "c": { "mtime": 1, "per": [] } });
        let copy = json!({ "a": { "mtime": 1, "per": [2] }, "b": { "mtime": 2, "per": [2] }, "d": { "mtime": 1, "per": [] } });
        assert_eq!(
            ledger_differences(real.to_string().as_bytes(), copy.to_string().as_bytes()),
            1
        );
    }
}
