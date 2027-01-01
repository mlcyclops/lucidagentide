// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The controller's lines in the event log (`lucid-events.ndjson`), with the names of `EventName` in
//! `harness/contracts.ts`. Metadata only: no prompt text and no token. A line that cannot be written is an error,
//! so that what it records does not happen.

use std::io::Write as _;
use std::path::PathBuf;

use lucid_session::turn_recovery::snowflake_next;
use serde_json::{Map, Value, json};

use super::now_iso;
use super::pairings::Pairings;

/// Where controller events go.
#[derive(Debug, Clone)]
pub struct Audit {
    /// The event log.
    events: PathBuf,
}

impl Audit {
    /// The log `events` (`~/.omp/lucid-events.ndjson`).
    #[must_use]
    pub const fn new(events: PathBuf) -> Self {
        Self { events }
    }

    /// One event of a run and a session, with its own fields.
    ///
    /// # Errors
    /// The line was not written.
    pub fn emit(
        &self,
        event: &str,
        run_id: &str,
        session_id: &str,
        fields: Value,
    ) -> Result<(), String> {
        let mut line = Map::new();
        line.insert("event_id".into(), json!(snowflake_next()));
        line.insert("ts".into(), json!(now_iso()));
        line.insert("event".into(), json!(event));
        line.insert("run_id".into(), json!(run_id));
        line.insert("session_id".into(), json!(session_id));
        if let Value::Object(fields) = fields {
            line.extend(fields);
        }
        let mut text = Value::Object(line).to_string();
        text.push('\n');
        let write = || -> std::io::Result<()> {
            if let Some(folder) = self.events.parent() {
                std::fs::create_dir_all(folder)?;
            }
            let mut options = std::fs::OpenOptions::new();
            options.create(true).append(true);
            options.open(&self.events)?.write_all(text.as_bytes())
        };
        write().map_err(|e| format!("the event log cannot be written: {e}"))
    }

    /// The line of a verdict the tier policy of a remote lane came to, under the pairing that has the lane.
    ///
    /// # Errors
    /// The line was not written: the caller refuses the action.
    pub fn tier_verdict(
        &self,
        pairings: &Pairings,
        lane_id: &str,
        ruling: &str,
        tier: &str,
        reason: &str,
    ) -> Result<(), String> {
        let pairing = pairings.for_lane(lane_id);
        let id = pairing.as_ref().map_or("unknown", |p| p.id.as_str());
        let name = pairing.as_ref().map_or("", |p| p.name.as_str());
        let reason: String = reason.chars().take(200).collect();
        self.emit(
            "controller_ruling",
            &snowflake_next(),
            &format!("controller:{id}"),
            json!({ "pairing": name, "lane_id": lane_id, "ruling": ruling, "tier": tier, "reason": reason, "backend": "tier-policy" }),
        )
    }
}
