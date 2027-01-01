// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! What the engine gives the fleet lanes ([`LaneHost`]): the start of the chat without the tools that need the window,
//! and the chat's rules over the lane's own folder. No route uses it yet.
//!
//! The lane manager calls this on threads of its own: a start blocks.

use std::collections::BTreeSet;
use std::fs::OpenOptions;
use std::io::{self, Write as _};
use std::path::Path;
use std::sync::Arc;

use lucid_features::lanes::manager::{LaneHost, LaneRef};
use lucid_features::lanes::view::LaneSessionRecord;
use lucid_models::omp_start::Ready;
use lucid_policy::egress_policy::EgressChoice;
use lucid_policy::exec_policy::ExecStore;
use lucid_policy::managed_config::managed_fleet_max_lanes;
use lucid_policy::network_whitelist::WhitelistContext;
use lucid_session::agent_turn::{Decision, Judge, Network, Policy, Rules, Site};

use super::approve;
use super::launch::Launcher;
use crate::log::log;

/// The lanes of one engine.
#[derive(Debug, Clone)]
pub struct Lanes {
    launcher: Arc<Launcher>,
}

impl Lanes {
    /// Lanes that start as the chat of `launcher` does.
    pub const fn new(launcher: Arc<Launcher>) -> Self {
        Self { launcher }
    }
}

impl LaneHost for Lanes {
    fn ready(&self, lane: &LaneRef, _running: bool) -> Result<Ready, String> {
        self.launcher.launch_lane(&lane.id, Path::new(&lane.cwd))
    }

    fn judge(&self, lane: &LaneRef) -> Box<dyn Judge> {
        Box::new(Rules(Lane {
            launcher: Arc::clone(&self.launcher),
            folder: lane.cwd.clone(),
        }))
    }

    fn master_model(&self) -> String {
        self.launcher.last_model()
    }

    fn max_lanes(&self) -> Option<usize> {
        let policy = self.launcher.policy();
        let cap = managed_fleet_max_lanes(policy.policy.config())?;
        Some(usize::try_from(cap).unwrap_or(usize::MAX))
    }

    /// `appendLaneLedger()`: one line, and a lane does not fail over it.
    fn record_lane_session(&self, record: &LaneSessionRecord) {
        let ledger = self.launcher.home().join(".omp/lucid-fleet-lanes.jsonl");
        let line = serde_json::to_string(record).map_err(io::Error::from);
        let written = line.and_then(|line| {
            let mut file = OpenOptions::new().create(true).append(true).open(ledger)?;
            writeln!(file, "{line}")
        });
        if let Err(e) = written {
            log(format_args!(
                "fleet: a lane session is not in the ledger: {e}"
            ));
        }
    }

    fn log(&self, line: &str) {
        log(format_args!("fleet: {line}"));
    }
}

/// What the rules read for one lane. Its auto mode and session grants are the lane manager's.
struct Lane {
    launcher: Arc<Launcher>,
    folder: String,
}

impl Policy for Lane {
    fn confined(&self, session: &str) -> Option<BTreeSet<String>> {
        self.launcher.inside(session).unwrap_or_else(|e| {
            log(format_args!("fleet: no public site is opened: {e}"));
            Some(BTreeSet::new())
        })
    }

    /// A card waits in the lane's window until its time is up.
    fn person(&self, _: &str) -> bool {
        true
    }

    fn asks_all(&self, _: &str) -> bool {
        false
    }

    fn context(&self, _: &str) -> WhitelistContext {
        WhitelistContext {
            project: Some(self.folder.clone()),
            r#loop: Some(false),
        }
    }

    fn commands(&self) -> ExecStore {
        approve::commands(&self.launcher)
    }

    fn network(&self) -> Network {
        approve::network(&self.launcher)
    }

    fn keep_program(&self, program: &str) -> io::Result<()> {
        approve::keep_program(&self.launcher, program)
    }

    fn keep_everything(&self) -> io::Result<()> {
        approve::keep_everything(&self.launcher)
    }

    fn keep_site(&self, site: &Site, choice: EgressChoice) -> io::Result<()> {
        approve::keep_site(&self.launcher, site, choice)
    }

    fn record(&self, decision: &Decision) {
        let Some(of) = approve::audited(decision) else {
            return;
        };
        let calls = self.launcher.calls().clone();
        self.launcher.runtime().spawn(async move {
            if let Err(e) = calls.record_decision(&of).await {
                log(format_args!("fleet: a decision is not in the audit: {e}"));
            }
        });
    }
}
