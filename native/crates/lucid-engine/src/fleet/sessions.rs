// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The sessions the lanes of this program have open, told to other LUCIDs on the same home as the TypeScript engine
//! tells its own (`desktop/live_sessions.ts`): they then neither run a job in one nor archive it.

use std::collections::BTreeSet;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use lucid_features::lanes::manager::LaneManager;
use serde_json::json;

use crate::log::log;

fn record(home: &Path) -> PathBuf {
    let folder = home.join(".omp/agent/lucid-live-sessions");
    folder.join(format!("engine-{}.json", std::process::id()))
}

/// The sessions lanes have open; `stopped`: those only stopped lanes hold.
#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct Open {
    ids: BTreeSet<String>,
    stopped: BTreeSet<String>,
}

pub(super) fn open(lanes: &LaneManager) -> Open {
    let mut open = Open::default();
    let mut running = BTreeSet::new();
    for lane in lanes.owners() {
        let Some(session) = lane.session_id.filter(|id| !id.is_empty()) else {
            continue;
        };
        if lane.status != "stopped" {
            running.insert(session.clone());
        }
        open.ids.insert(session);
    }
    open.stopped = open.ids.difference(&running).cloned().collect();
    open
}

pub(super) fn publish(home: &Path, open: &Open) {
    let at = SystemTime::now().duration_since(UNIX_EPOCH);
    let at = u64::try_from(at.map_or(0, |at| at.as_millis())).unwrap_or(u64::MAX);
    let (ids, stopped) = (&open.ids, &open.stopped);
    let text = json!({ "pid": std::process::id(), "at": at, "ids": ids, "stopped": stopped });
    if let Err(e) = write(&record(home), &text.to_string()) {
        log(format_args!(
            "fleet: the open sessions were not published: {e}"
        ));
    }
}

fn write(file: &Path, text: &str) -> io::Result<()> {
    if let Some(folder) = file.parent() {
        fs::create_dir_all(folder)?;
    }
    // Renamed into place: a reader never sees half a file.
    let half = file.with_extension("json.tmp");
    fs::write(&half, text)?;
    fs::rename(&half, file)
}

/// Removes the record: the lanes are let go.
pub(super) fn withdraw(home: &Path) {
    // One that stays ages out.
    let _ = fs::remove_file(record(home));
}
