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
use std::sync::{Arc, Mutex, PoisonError};

use lucid_features::lanes::manager::{LaneHost, LaneRef, WebSearch};
use lucid_features::lanes::view::LaneSessionRecord;
use lucid_models::omp_start::Ready;
use lucid_policy::egress_policy::EgressChoice;
use lucid_policy::exec_policy::ExecStore;
use lucid_policy::managed_config::managed_fleet_max_lanes;
use lucid_policy::network_whitelist::WhitelistContext;
use lucid_session::agent_turn::{
    Decision, Judge, Network, Policy, Rules, Site, WebRule, WebTarget,
};
use lucid_workspace::fleet_resources::{PressureSample, pressure_of};
use lucid_workspace::repo_fs::global_config_paths;
use lucid_workspace::repo_tracker::RepoTracker;
use serde_json::{Value, json};

use super::approve;
use super::launch::Launcher;
use crate::log::log;

/// The lanes of one engine.
#[derive(Debug, Clone)]
pub struct Lanes {
    launcher: Arc<Launcher>,
    /// The repository each lane's session works on.
    repos: Arc<RepoTracker>,
    /// The last reading of the machine.
    pressure: Arc<Mutex<Option<PressureSample>>>,
}

impl Lanes {
    /// Lanes that start as the chat of `launcher` does.
    pub fn new(launcher: Arc<Launcher>) -> Self {
        let env = launcher.env();
        let configs = global_config_paths(|name| env.get(name).map(Into::into));
        let repos = Arc::new(RepoTracker::new(configs.into()));
        Self {
            launcher,
            repos,
            pressure: Arc::default(),
        }
    }

    fn rules(&self, folder: &str) -> Rules<Lane> {
        Rules(Lane {
            launcher: Arc::clone(&self.launcher),
            folder: folder.to_owned(),
        })
    }

    /// What the TypeScript engine says to `ask`; null when it does not answer. Blocks.
    fn engine(&self, ask: &Value) -> Value {
        let calls = self.launcher.calls();
        let answer = self.launcher.runtime().block_on(calls.lane_host(ask));
        answer.unwrap_or_else(|e| {
            log(format_args!("fleet: the engine did not answer a lane: {e}"));
            Value::Null
        })
    }

    /// Tells the TypeScript engine, and does not wait.
    fn tell_engine(&self, what: Value) {
        let calls = self.launcher.calls().clone();
        self.launcher.runtime().spawn(async move {
            if let Err(e) = calls.lane_host(&what).await {
                log(format_args!(
                    "fleet: the engine did not hear of a lane: {e}"
                ));
            }
        });
    }
}

/// Never two readings of the machine closer than this: a status poll rides the last one.
const PRESSURE_GAP_MS: i64 = 2_000;

impl LaneHost for Lanes {
    fn ready(&self, lane: &LaneRef, _running: bool) -> Result<Ready, String> {
        self.launcher.launch_lane(&lane.id, Path::new(&lane.cwd))
    }

    fn judge(&self, lane: &LaneRef) -> Box<dyn Judge> {
        Box::new(self.rules(&lane.cwd))
    }

    fn master_session_id(&self) -> Option<String> {
        let answer = self.engine(&json!({ "op": "session" }));
        answer["id"].as_str().map(ToOwned::to_owned)
    }

    fn preface(&self, lane: &LaneRef) -> String {
        let ask = json!({ "op": "preface", "laneId": lane.id, "name": lane.name, "cwd": lane.cwd });
        self.engine(&ask)["text"]
            .as_str()
            .unwrap_or_default()
            .to_owned()
    }

    fn on_write(&self, lane: &LaneRef, path: &str) {
        self.tell_engine(
            json!({ "op": "write", "laneId": lane.id, "name": lane.name, "cwd": lane.cwd, "path": path }),
        );
    }

    fn interject(&self, lane_id: &str, note: &str) {
        self.tell_engine(json!({ "op": "interject", "laneId": lane_id, "text": note }));
    }

    fn carried_notes(&self, lane_id: &str) -> String {
        let answer = self.engine(&json!({ "op": "carried", "laneId": lane_id }));
        answer["text"].as_str().unwrap_or_default().to_owned()
    }

    fn web_search(&self, session_id: Option<&str>) -> WebSearch {
        let rules = self.rules("");
        if rules.0.confined(session_id.unwrap_or_default()).is_some() {
            WebSearch::Block
        } else if rules.0.network().whitelist.posture.allow_web_search {
            WebSearch::Allow
        } else {
            WebSearch::Ask
        }
    }

    fn web_rule(&self, lane: &LaneRef, session_id: &str, target: WebTarget<'_>) -> WebRule {
        self.rules(&lane.cwd).web_read(session_id, target)
    }

    fn any_site(&self, session_id: &str) -> bool {
        let rules = self.rules("");
        rules.0.confined(session_id).is_none() && rules.0.network().managed.is_none()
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

    fn observe_call(&self, session_id: Option<&str>, call: &Value, cwd: &str) {
        self.repos.observe(session_id, call, cwd);
    }

    fn repo(&self, session_id: Option<&str>, cwd: &str) -> Option<Value> {
        serde_json::to_value(self.repos.peek(session_id, cwd)).ok()
    }

    /// A new reading when the last is old enough. Blocks for the time the processors are watched.
    fn pressure(&self) -> Option<PressureSample> {
        let mut last = self.pressure.lock().unwrap_or_else(PoisonError::into_inner);
        let now = self.now();
        if last.is_none_or(|read| now.saturating_sub(read.at) >= PRESSURE_GAP_MS)
            && let Some(snap) = crate::system::snapshot()
        {
            *last = Some(pressure_of(&snap, now));
        }
        *last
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
