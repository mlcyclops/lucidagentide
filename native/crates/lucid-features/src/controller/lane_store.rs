// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! `controller-lanes.json` (`desktop/controller/lane_store.ts`): what a controller lane needs to come back after an
//! engine restart. A file that does not read is never taken for an empty one and never written over.

use std::io::Write as _;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use super::{StoreError, as_only_writer};
use crate::lanes::holder::LaneTurnRecord;
use crate::lanes::manager::is_lane_id;

/// The review worktree of a remote lane in a git folder.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[expect(clippy::exhaustive_structs, reason = "the TS record")]
pub struct Worktree {
    /// The repository.
    pub root: String,
    /// The worktree's folder.
    pub path: String,
    /// Its branch.
    pub branch: String,
}

/// A turn the engine started and has not seen settle.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[expect(clippy::exhaustive_structs, reason = "the TS record")]
pub struct InFlight {
    /// The turn's run.
    pub run_id: String,
    /// When it started.
    pub at: String,
    /// What was asked.
    pub text: String,
}

/// One lane of a controller.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[expect(clippy::exhaustive_structs, reason = "the TS record")]
pub struct ControllerLane {
    /// The lane.
    pub id: String,
    /// The pairing it belongs to.
    pub pairing_id: String,
    /// Its name in the view.
    pub name: String,
    /// The pairing's folder, or the matching one of its review worktree.
    pub cwd: String,
    /// Its model.
    pub model: String,
    /// The omp session a restart loads again. The key is always there, its value may be `null`.
    #[serde(deserialize_with = "Option::deserialize")]
    pub session_id: Option<String>,
    /// Settled turns.
    pub turns: u64,
    /// What was said.
    pub transcript: Vec<LaneTurnRecord>,
    /// Its review worktree.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub worktree: Option<Worktree>,
    /// The turn that runs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub in_flight: Option<InFlight>,
    /// When the turn an engine restart cut off had started.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub interrupted: Option<String>,
    /// Fields this build does not know, written back as they were.
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

#[derive(Serialize, Deserialize)]
struct Stored {
    lanes: Vec<ControllerLane>,
}

/// The records in `file`.
#[derive(Debug, Clone)]
pub struct LaneStore {
    file: PathBuf,
}

impl LaneStore {
    /// `controller-lanes.json` of a data folder.
    #[must_use]
    pub const fn new(file: PathBuf) -> Self {
        Self { file }
    }

    /// Every record; none yet when there is no file.
    ///
    /// # Errors
    /// The file cannot be read, or is not what this program writes.
    pub fn all(&self) -> Result<Vec<ControllerLane>, String> {
        let raw = match std::fs::read(&self.file) {
            Ok(raw) => raw,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(e) => return Err(format!("controller lane store unreadable: {e}")),
        };
        // As `JSON.parse` reads it: the TypeScript engine writes what `JSON.stringify` does, half an emoji included.
        let lanes = lucid_base::json::from_slice::<Stored>(&raw)
            .ok()
            .map(|stored| stored.lanes)
            .filter(|lanes| {
                lanes.iter().all(|lane| {
                    is_lane_id(&lane.id)
                        && lane
                            .transcript
                            .iter()
                            .all(|t| t.role == "user" || t.role == "assistant")
                })
            });
        lanes.ok_or_else(|| "controller lane store is malformed".to_owned())
    }

    /// Why nothing can be recorded, or `None`.
    #[must_use]
    pub fn broken(&self) -> Option<String> {
        self.all().err()
    }

    /// The record of `id`; none of a file that cannot be used.
    #[must_use]
    pub fn get(&self, id: &str) -> Option<ControllerLane> {
        self.all().ok()?.into_iter().find(|lane| lane.id == id)
    }

    /// Reads, changes and writes under the lock. False: the file is broken and stays as it is.
    fn change(
        &self,
        change: impl FnOnce(&mut Vec<ControllerLane>) -> bool,
    ) -> Result<bool, StoreError> {
        as_only_writer(&self.file, || {
            let Ok(mut lanes) = self.all() else {
                return Ok(false);
            };
            if change(&mut lanes) {
                save(&self.file, &Stored { lanes })
                    .map_err(|e| StoreError::Failed(e.to_string()))?;
            }
            Ok(true)
        })?
    }

    /// Inserts or replaces by id. False: nothing was written, the file is broken.
    ///
    /// # Errors
    /// Nothing was written.
    pub fn put(&self, lane: &ControllerLane) -> Result<bool, StoreError> {
        self.change(|lanes| {
            match lanes.iter_mut().find(|held| held.id == lane.id) {
                Some(held) => held.clone_from(lane),
                None => lanes.push(lane.clone()),
            }
            true
        })
    }

    /// Replaces the record of `lane_id` with what `change` makes of it, when `change` says it did. A record that is
    /// gone stays gone.
    ///
    /// # Errors
    /// Nothing was written.
    pub fn update(
        &self,
        lane_id: &str,
        change: impl FnOnce(&mut ControllerLane) -> bool,
    ) -> Result<(), StoreError> {
        self.change(|lanes| {
            lanes
                .iter_mut()
                .find(|lane| lane.id == lane_id)
                .is_some_and(change)
        })
        .map(drop)
    }

    /// # Errors
    /// Nothing was written.
    pub fn delete(&self, id: &str) -> Result<(), StoreError> {
        self.change(|lanes| {
            let before = lanes.len();
            lanes.retain(|lane| lane.id != id);
            lanes.len() != before
        })
        .map(drop)
    }
}

/// The whole file or nothing, readable by its owner only.
fn save(file: &Path, stored: &Stored) -> std::io::Result<()> {
    let mut text = serde_json::to_string_pretty(stored).map_err(std::io::Error::other)?;
    text.push('\n');
    let mut tmp = file.as_os_str().to_owned();
    tmp.push(format!(".tmp-{}", std::process::id()));
    let mut options = std::fs::OpenOptions::new();
    // Never into what an earlier run left under this name: its rights, or where a link there points, would stay.
    let _ = std::fs::remove_file(&tmp); // none there is the rule
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    options.open(&tmp)?.write_all(text.as_bytes())?;
    std::fs::rename(&tmp, file)
}
