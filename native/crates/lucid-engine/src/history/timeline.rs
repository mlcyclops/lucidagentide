// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! One list of every conversation on this machine, over all folders, and the ledger that says which of them a fleet
//! lane ran (`desktop/timeline.ts`). The ledger is only read: the TypeScript engine writes it.

use std::collections::HashMap;
use std::path::Path;
use std::sync::LazyLock;

use lucid_session::util::js_trim;
use regex::Regex;
use serde_json::{Value, json};

use super::index::{Index, Transcript, archive_root};
use super::text::{Kind, Meta};

/// One line of the lane-session ledger.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct LaneRecord {
    pub(super) at: f64,
    pub(super) lane_id: String,
    pub(super) name: String,
    pub(super) session_id: String,
}

/// The events a line may name. Another one is junk and labels no session.
const EVENTS: [&str; 8] = [
    "spawn", "respawn", "promote", "demote", "probe", "recover", "reattach", "relocate",
];

fn record(line: &str) -> Option<LaneRecord> {
    let row = lucid_base::json::parse(line).ok()?;
    let text = |key: &str| row[key].as_str();
    text("cwd")?;
    EVENTS.contains(&text("event")?).then_some(())?;
    Some(LaneRecord {
        session_id: text("sessionId").filter(|s| !s.is_empty())?.to_owned(),
        lane_id: text("laneId")?.to_owned(),
        name: text("name")?.to_owned(),
        at: row["at"].as_f64()?,
    })
}

/// The ledger at `path`, oldest first; torn and foreign lines are passed over.
pub(super) fn ledger(path: &Path) -> Vec<LaneRecord> {
    std::fs::read(path).map_or_else(
        |_| Vec::new(),
        |bytes| {
            String::from_utf8_lossy(&bytes)
                .split('\n')
                .filter(|l| !js_trim(l).is_empty())
                .filter_map(record)
                .collect()
        },
    )
}

/// Session id to the name of the lane that ran it; the newest line has the freshest name (`laneSessionNames`).
pub(super) fn lane_names(path: &Path) -> HashMap<String, String> {
    ledger(path)
        .into_iter()
        .map(|r| (r.session_id, r.name))
        .collect()
}

/// Folders only a throwaway run of the repository's own tests creates.
static SELF_TEST_FOLDER: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new("(?i)^(?:omp[-_]echo[-_]|(?:lucid|omp)[-_](?:test|selftest|smoke|demo|fixture|tmp))")
        .expect("constant pattern")
});
/// The prompts those scripts send. A title alone never counts.
static SELF_TEST_TITLE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new("(?i)^(?:(?:ping|go|ok|hi|hello|test|noop)$|turn [0-9]+: add some context)")
        .expect("constant pattern")
});

/// The last part of a path.
fn base_name(path: &str) -> &str {
    path.trim_end_matches(['/', '\\'])
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or_default()
}

fn is_self_test(folder: &str, title: &str, turns: u64) -> bool {
    SELF_TEST_FOLDER.is_match(folder) || (turns <= 2 && SELF_TEST_TITLE.is_match(js_trim(title)))
}

/// What a timeline request asks.
#[derive(Debug, Clone, Default)]
pub(super) struct Query {
    /// `limit` and `offset` as JavaScript reads the parameters.
    pub(super) limit: f64,
    pub(super) offset: f64,
    pub(super) self_test: bool,
    /// `chat`, `lane` or `ingest`.
    pub(super) kind: Option<String>,
}

struct Lane<'a> {
    record: &'a LaneRecord,
    events: u64,
}

/// A session of the timeline, before it is written.
struct Seen<'a> {
    file: &'a Transcript,
    meta: &'a Meta,
    lane: Option<&'a Lane<'a>>,
    kind: &'static str,
    folder: &'a str,
    junk: bool,
}

impl Seen<'_> {
    fn json(&self) -> Value {
        let mut row = json!({
            "sessionId": self.meta.id,
            "kind": self.kind,
            "title": self.meta.title,
            "cwd": self.file.parsed.scwd,
            "wsName": self.folder,
            "model": self.meta.model,
            "turns": self.meta.turns,
            "updatedAt": self.file.mtime_ms,
        });
        if let Some(lane) = self.lane {
            row["laneId"] = json!(lane.record.lane_id);
            row["laneName"] = json!(lane.record.name);
            row["laneEvents"] = json!(lane.events);
        }
        if self.junk {
            row["selfTest"] = Value::Bool(true);
        }
        row
    }
}

/// `index` and `limit` of `Array.slice`: whole numbers, within the list.
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::as_conversions,
    reason = "not negative, and past the end of any list is its end"
)]
fn position(x: f64) -> usize {
    x.max(0.0) as usize
}

/// The page of `/api/timeline` (`listTimeline`).
pub(super) fn page(index: &Index, root: &Path, ledger_path: &Path, query: &Query) -> Value {
    let records = ledger(ledger_path);
    let mut lanes: HashMap<&str, Lane<'_>> = HashMap::new();
    for r in &records {
        lanes
            .entry(&r.session_id)
            .and_modify(|lane| {
                lane.events += 1;
                if r.at >= lane.record.at {
                    lane.record = r;
                }
            })
            .or_insert(Lane {
                record: r,
                events: 1,
            });
    }
    let files = [index.scan(root), index.scan(&archive_root(root))];
    let mut entries = Vec::new();
    for file in files.iter().flatten() {
        // One that cannot be read right now comes back with the next request.
        let Some(meta) = file.parsed.meta.as_ref().filter(|_| !file.unreadable) else {
            continue;
        };
        let lane = lanes.get(meta.id.as_str());
        let kind = match (meta.kind, lane) {
            (Kind::Ingest, _) => "ingest",
            (_, Some(_)) => "lane",
            _ => "chat",
        };
        if query.kind.as_deref().is_some_and(|wanted| wanted != kind) {
            continue;
        }
        let folder = base_name(&file.parsed.scwd);
        entries.push(Seen {
            file,
            meta,
            lane,
            kind,
            folder,
            junk: is_self_test(folder, &meta.title, meta.turns),
        });
    }
    let self_test = entries.iter().filter(|e| e.junk).count();
    entries.retain(|e| query.self_test || !e.junk);
    // Stable: at one time the sessions folder comes before the archive, as it was listed.
    entries.sort_by(|a, b| b.file.mtime_ms.total_cmp(&a.file.mtime_ms));
    let total = entries.len();
    let limit = position(query.limit.clamp(1.0, 500.0));
    let shown: Vec<Value> = entries
        .iter()
        .skip(position(query.offset))
        .take(limit)
        .map(Seen::json)
        .collect();
    json!({ "entries": shown, "total": total, "selfTest": self_test })
}
