// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Which program has the controller lanes, how they come back after a restart, and how one ends.
//!
//! One LUCID on a data folder has them: the lock `controller-lanes` says which, as the TypeScript engine takes it.
//! A lane comes back idle on its own id and omp session; a turn that ran when the engine ended is reported
//! interrupted and never run again.

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::thread;
use std::time::Duration;

use lucid_base::common_lock::group_lock;
use lucid_relay_client::store::Pairing;
use lucid_session::turn_recovery::snowflake_next;
use serde_json::{Map, Value, json};

use super::audit::Audit;
use super::lane_store::{ControllerLane, LaneStore};
use super::pairings::Pairings;
use super::routes::RESTORE_WAIT;
use super::{Controller, ControllerHost, Gate, StoreError, lane_policy};
use crate::lanes::holder::LaneTurnRecord;
use crate::lanes::manager::{Force, LaneManager, Resume, SpawnOptions};
use crate::lanes::worktree::{LaneWorktree, close_lane_worktree, lane_worktree_record};

/// The reply a turn that an engine restart cut off gets in its lane's transcript.
const INTERRUPTED_NOTE: &str = "[LUCID] This turn was interrupted by an engine restart and was not re-run. Send a follow-up to continue.";

/// A lane's turn, held while it runs.
pub(super) struct Place {
    starting: Arc<Mutex<HashSet<String>>>,
    lane: String,
}

impl Drop for Place {
    fn drop(&mut self) {
        let mut starting = self.starting.lock().unwrap_or_else(PoisonError::into_inner);
        starting.remove(&self.lane);
    }
}

impl Controller {
    /// The controller whose files are in `data_root` and whose events go to `events`. It has no lanes until
    /// [`tick`](Self::tick) took them.
    pub fn new(host: Arc<dyn ControllerHost>, data_root: PathBuf, events: PathBuf) -> Arc<Self> {
        Arc::new(Self {
            host,
            pairings: Pairings::new(data_root.join("controller-pairings.json")),
            records: LaneStore::new(data_root.join("controller-lanes.json")),
            audit: Audit::new(events),
            data_root,
            gate: Mutex::new(Gate {
                restoring: true,
                lock: None,
                waiting: HashSet::new(),
                asked: false,
            }),
            opened: Condvar::new(),
            writes: Mutex::new(()),
            revokes: Mutex::new(()),
            starting: Arc::default(),
            restore_wait: RESTORE_WAIT,
        })
    }

    /// The pairing of a header token.
    pub fn verify(&self, token: Option<&str>) -> Option<Pairing> {
        self.pairings.verify(token)
    }

    pub(super) fn claim_turn(&self, lane_id: &str) -> Option<Place> {
        let mut starting = self.starting.lock().unwrap_or_else(PoisonError::into_inner);
        starting.insert(lane_id.to_owned()).then(|| Place {
            starting: Arc::clone(&self.starting),
            lane: lane_id.to_owned(),
        })
    }

    fn gate(&self) -> std::sync::MutexGuard<'_, Gate> {
        self.gate.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Nothing answers until [`open`](Self::open).
    fn shut(&self) {
        self.gate().restoring = true;
    }

    fn open(&self) {
        self.gate().restoring = false;
        self.opened.notify_all();
    }

    /// After a restore: a release meanwhile leaves the routes shut until the next look.
    fn open_if_held(&self) {
        if self.holds_lanes() {
            self.open();
        }
    }

    /// One look, for the program that owns the group: takes the lanes when no other has them, and brings them
    /// back; or, once they are here, brings back what a holder of a closed engine has let go of. Blocks.
    pub fn tick(self: &Arc<Self>) {
        let (held, asked) = {
            let gate = self.gate();
            (gate.lock.is_some(), gate.asked)
        };
        if held {
            return self.take_back_waiting();
        }
        if !self.host.ready() {
            return;
        }
        // The first look waits for an engine that is closing; later ones only look.
        let wait = Duration::from_secs(if asked { 0 } else { 2 });
        let lock = match group_lock(&self.data_root, "controller-lanes", wait) {
            Ok(lock) => lock,
            Err(e) => {
                self.host.log(&format!("the controller lanes lock: {e}"));
                None
            }
        };
        let Some(lock) = lock else {
            if !asked {
                self.host.log("another LUCID on this data folder has the controller lanes: none is brought back or started here");
                self.gate().asked = true;
                self.open();
            }
            return;
        };
        {
            let mut gate = self.gate();
            gate.lock = Some(lock);
            gate.asked = true;
            gate.restoring = true;
        }
        let _again = AgainOnPanic(self);
        match self.restore(None) {
            Ok(back) if !back.is_empty() => {
                self.host.log(&format!("restored {}", back.join(", ")));
            }
            Ok(_) => {}
            Err(e) => self.host.log(&format!("lane restore failed: {e}")),
        }
        self.open_if_held();
    }

    /// Whether a turn of a controller's lane is under way, one with an open question included: a change of the group's
    /// owner waits for it.
    pub fn busy(&self) -> bool {
        // Without the lock none of the lanes is this program's, and none is opened to ask.
        if self.gate().lock.is_none() {
            return false;
        }
        let starting = self.starting.lock().unwrap_or_else(PoisonError::into_inner);
        if !starting.is_empty() {
            return true;
        }
        drop(starting);
        let lanes = self.host.lanes();
        lanes.lane_views().iter().any(|view| {
            let supervised = lanes.lane_policy(&view.id).is_some_and(|(is, _)| is);
            supervised && lanes.lane_running(&view.id) == Some(true)
        })
    }

    /// Whether the controller's lanes are this program's.
    fn holds_lanes(&self) -> bool {
        self.gate().lock.is_some()
    }

    /// The group left this program, or the program ends: the lanes are let go of, and with them the lock. Call it
    /// before the lanes themselves are, so that no turn that goes on elsewhere is recorded as over.
    pub fn release(&self) {
        let mut gate = self.gate();
        gate.lock = None;
        gate.asked = false;
        gate.restoring = true;
        gate.waiting.clear();
    }

    fn take_back_waiting(self: &Arc<Self>) {
        let free: HashSet<String> = {
            let gate = self.gate();
            let free = |id: &&String| !self.host.held_elsewhere(id);
            gate.waiting.iter().filter(free).cloned().collect()
        };
        if free.is_empty() || !self.host.ready() {
            return;
        }
        self.shut();
        let _again = AgainOnPanic(self);
        if let Err(e) = self.restore(Some(&free)) {
            self.host.log(&format!("lane restore failed: {e}"));
        }
        self.gate().waiting.retain(|id| !free.contains(id));
        self.open_if_held();
    }

    /// Brings recorded lanes back, all or `only`, and gives the ids that came back.
    fn restore(self: &Arc<Self>, only: Option<&HashSet<String>>) -> Result<Vec<String>, String> {
        let lanes = self.host.lanes();
        // Held lanes first, so that one still running is found running and not started a second time.
        for (id, back) in lanes.restore_supervised() {
            if let Err(why) = back {
                self.host.log(&format!("{id} did not come back: {why}"));
            }
        }
        if let Some(why) = self.pairings.broken().or_else(|| self.records.broken()) {
            self.host.log(&format!(
                "{why}: no controller lane runs until the file is put right"
            ));
            // Nothing says which pairing has a lane or under what policy, so none runs. The files stay.
            for view in lanes.lane_views() {
                if lanes
                    .lane_policy(&view.id)
                    .is_some_and(|(supervised, _)| supervised)
                {
                    let _ = lanes.remove(&view.id, Force::Yes);
                }
            }
            return Ok(Vec::new());
        }
        let (mut back, mut kept, mut ended) = (Vec::new(), Vec::new(), Vec::new());
        for record in self.records.all()? {
            if only.is_some_and(|only| !only.contains(&record.id)) {
                continue;
            }
            // Let go of meanwhile: the rest is for whoever takes them.
            if !self.holds_lanes() {
                return Ok(back);
            }
            match self.bring_back(&lanes, &record) {
                Ok(Brought::Back) => back.push(record.id),
                Ok(Brought::Later) => kept.push(record.id),
                Ok(Brought::Ended) => {}
                // One lane's trouble is its own: nothing of it runs on unchecked, and the others still come. Its
                // record stays for a later start.
                Err(why) => {
                    self.host
                        .log(&format!("{} was not restored: {why}", record.id));
                    if lanes.lane_running(&record.id).is_some() {
                        let _ = lanes.remove(&record.id, Force::Yes);
                    }
                    ended.push(record.id);
                }
            }
        }
        if only.is_none() {
            self.gate().waiting = kept.iter().cloned().collect();
            // Every other lane id a pairing held ended with the earlier engine.
            let stay: HashSet<String> = back.iter().chain(&kept).chain(&ended).cloned().collect();
            self.pairings
                .retain_lanes(&stay)
                .map_err(|e| e.to_string())?;
            // A held lane nothing recorded came back with the others: its controller would never see it.
            for view in lanes.lane_views() {
                let supervised = lanes.lane_policy(&view.id).is_some_and(|(is, _)| is);
                if supervised && self.records.get(&view.id).is_none() {
                    let _ = lanes.remove(&view.id, Force::Yes);
                }
            }
        }
        Ok(back)
    }

    fn bring_back(
        self: &Arc<Self>,
        lanes: &LaneManager,
        record: &ControllerLane,
    ) -> Result<Brought, String> {
        let pairing = self.pairings.by_id(&record.pairing_id);
        let name = pairing.as_ref().map_or("", |p| p.name.as_str());
        let session = record
            .session_id
            .clone()
            .unwrap_or_else(|| format!("controller:{}", record.pairing_id));
        let line = |ruling: &str, session: &str, reason: Option<&str>, branch: Option<&Value>| {
            let mut fields = json!({ "pairing": name, "lane_id": record.id, "ruling": ruling, "backend": "lane-lifecycle" });
            if let Some(reason) = reason {
                fields["reason"] = json!(reason.chars().take(200).collect::<String>());
            }
            if let Some(branch) = branch {
                fields["branch"] = branch.clone();
            }
            self.audit
                .emit("controller_ruling", &snowflake_next(), session, fields)
        };
        // Its agent may still run under a holder that did not answer: the folder is in use, so the lane is neither
        // ended nor started over it; a later start tries the holder again.
        if let Some(why) = lanes.unreached_holder(&record.id) {
            let why = format!("its holder did not answer; tried again at the next start ({why})");
            line("lane_not_restored", &session, Some(&why), None)?;
            return Ok(Brought::Later);
        }
        if lanes.lane_running(&record.id).is_none() && self.host.held_elsewhere(&record.id) {
            let why = "its agent still runs under a holder this engine does not take back; tried again at the next start";
            line("lane_not_restored", &session, Some(why), None)?;
            return Ok(Brought::Later);
        }
        let end = |lanes: &LaneManager| {
            if lanes.lane_running(&record.id).is_some() {
                let _ = lanes.remove(&record.id, Force::Yes);
            }
        };
        let Some(pairing) = pairing.as_ref().filter(|p| p.lanes.contains(&record.id)) else {
            end(lanes);
            let why = "ended: its pairing was revoked before the engine restarted";
            let review = self
                .retire(&record.id, pairing.as_ref().map(|p| p.id.as_str()), why)
                .map_err(|e| e.to_string())?;
            line(
                "lane_not_restored",
                &session,
                Some("pairing revoked"),
                review.get("reviewBranch"),
            )?;
            return Ok(Brought::Ended);
        };
        // A parked lane runs no agent, and this record says more of it than the fleet's.
        let parked = lanes
            .lane_views()
            .iter()
            .any(|view| view.id == record.id && view.parked);
        let wanted = pairing.remote.as_ref().map(lane_policy);
        // A lane that came back under another policy than its pairing's is ended and started again.
        if parked
            || lanes
                .lane_policy(&record.id)
                .is_some_and(|held| held != (true, wanted))
        {
            end(lanes);
        }
        if lanes.lane_running(&record.id).is_some() {
            if let Some(flight) = &record.in_flight {
                self.await_resumed(lanes, &record.id, &flight.run_id)?;
            }
            let why = if record.in_flight.is_some() {
                "reattached to its running agent; the turn carries on"
            } else {
                "reattached to its running agent"
            };
            line("lane_restored", &session, Some(why), None)?;
            return Ok(Brought::Back);
        }
        self.start_again(lanes, record, pairing, &line, &session)
    }

    /// A new agent for a recorded lane, idle, with its session; ended when none can start.
    fn start_again(
        &self,
        lanes: &LaneManager,
        record: &ControllerLane,
        pairing: &Pairing,
        line: Line<'_>,
        session: &str,
    ) -> Result<Brought, String> {
        lanes.forget_parked(&record.id);
        let mut transcript = record.transcript.clone();
        if let Some(flight) = &record.in_flight {
            let turn = |role: &str, text: &str, error: Option<&str>| LaneTurnRecord {
                role: role.to_owned(),
                text: text.to_owned(),
                thinking: None,
                tools: None,
                error: error.map(str::to_owned),
            };
            transcript.push(turn("user", &flight.text, None));
            transcript.push(turn(
                "assistant",
                INTERRUPTED_NOTE,
                Some("interrupted by an engine restart"),
            ));
        }
        let mut options = SpawnOptions::in_folder(record.cwd.clone());
        options.id = Some(record.id.clone());
        options.name = Some(record.name.clone());
        options.model = Some(record.model.clone());
        options.supervised = true;
        options.remote = pairing.remote.as_ref().map(lane_policy);
        options.resume = record.session_id.clone().map(|session_id| Resume {
            session_id,
            transcript: transcript.clone(),
            turns: record.turns,
        });
        // The engine's own record of the worktree, for the git broker.
        options.worktree = record.worktree.as_ref().and_then(|tree| {
            serde_json::to_value(lane_worktree_record(&tree.root, &tree.path)?).ok()
        });
        let view = match lanes.spawn(options) {
            Ok(view) => view,
            Err(why) => {
                let ended = "ended: it could not start again after an engine restart";
                let review = self
                    .retire(&record.id, Some(&pairing.id), ended)
                    .map_err(|e| e.to_string())?;
                line(
                    "lane_not_restored",
                    session,
                    Some(&why),
                    review.get("reviewBranch"),
                )?;
                return Ok(Brought::Ended);
            }
        };
        let mut restored = record.clone();
        restored.transcript = transcript;
        restored.session_id.clone_from(&view.session_id);
        restored.model.clone_from(&view.model);
        if let Some(flight) = restored.in_flight.take() {
            restored.interrupted = Some(flight.at);
        }
        self.records.put(&restored).map_err(|e| e.to_string())?;
        let why = record
            .in_flight
            .as_ref()
            .map(|_| "a running turn was interrupted");
        line(
            "lane_restored",
            view.session_id.as_deref().unwrap_or(session),
            why,
            None,
        )?;
        Ok(Brought::Back)
    }

    /// A turn a reattach took up again records itself when it ends, as a live one does.
    fn await_resumed(
        self: &Arc<Self>,
        lanes: &LaneManager,
        lane_id: &str,
        run_id: &str,
    ) -> Result<(), String> {
        let place = self.claim_turn(lane_id);
        let (controller, manager) = (Arc::clone(self), lanes.clone());
        let (lane, run) = (lane_id.to_owned(), run_id.to_owned());
        thread::Builder::new()
            .name("controller resumed".to_owned())
            .spawn(move || {
                let _place = place;
                manager.join_resumed(&lane);
                controller.settle(&manager, &lane, &run);
            })
            .map_err(|e| e.to_string())?;
        Ok(())
    }

    /// Records a settled turn of `lanes`, the manager it ran on, and drops its mark. A lane closed meanwhile stays
    /// gone; a newer turn keeps its own mark. A record that cannot be written keeps the mark: at worst a finished
    /// turn is reported interrupted after a restart, never run twice. Once the lanes are let go of
    /// ([`release`](Self::release)) the turn is not over but with whoever takes them, so nothing is written.
    pub(super) fn settle(&self, lanes: &LaneManager, lane_id: &str, run_id: &str) {
        if !self.holds_lanes() {
            return;
        }
        let view = lanes.lane_views().into_iter().find(|v| v.id == lane_id);
        let written = self.records.update(lane_id, |record| {
            if record.in_flight.as_ref().is_none_or(|f| f.run_id != run_id) {
                return false;
            }
            record.transcript = lanes.lane_transcript(lane_id);
            if let Some(view) = view {
                record.session_id = view.session_id;
                record.model = view.model;
                record.turns = view.turns;
            }
            record.in_flight = None;
            true
        });
        if let Err(e) = written {
            self.host
                .log(&format!("the turn of {lane_id} was not recorded: {e}"));
        }
    }

    /// A controller lane is over. Its ownership and record go; what its review worktree holds is committed on its
    /// branch and the worktree removed, the branch kept. The lane itself is already gone from the fleet.
    pub(super) fn retire(
        &self,
        lane_id: &str,
        pairing_id: Option<&str>,
        why: &str,
    ) -> Result<Map<String, Value>, StoreError> {
        let record = self.records.get(lane_id);
        if let Some(pairing_id) = pairing_id {
            self.pairings.remove_lane(pairing_id, lane_id)?;
        }
        self.records.delete(lane_id)?;
        let mut review = Map::new();
        let Some(tree) = record.and_then(|r| r.worktree) else {
            return Ok(review);
        };
        review.insert("reviewBranch".into(), json!(tree.branch));
        let message = format!(
            "LUCID: remote lane {lane_id} {why}\n\nWhat the lane left uncommitted in its review worktree, committed by the engine so removing the worktree loses nothing."
        );
        let tree = LaneWorktree {
            root: tree.root,
            path: tree.path,
            branch: tree.branch,
        };
        match close_lane_worktree(&self.host.git(), &tree, &message) {
            Ok(commit) => review.insert("commit".into(), json!(commit)),
            Err(kept) => review.insert("worktreeKept".into(), json!(kept)),
        };
        Ok(review)
    }

    /// A person dismissed a lane from the fleet. Its controller's part in it ends too: it does not come back, and
    /// its review worktree ends as on a close.
    ///
    /// # Errors
    /// A record or the event line could not be written.
    pub fn forget(&self, lane_id: &str) -> Result<(), String> {
        let pairing = self.pairings.for_lane(lane_id);
        if pairing.is_none() && self.records.get(lane_id).is_none() {
            return Ok(());
        }
        let id = pairing.as_ref().map(|p| p.id.as_str());
        self.retire(lane_id, id, "dismissed by the user")
            .map_err(|e| e.to_string())?;
        self.audit.emit(
            "controller_ruling",
            &snowflake_next(),
            &format!("controller:{}", id.unwrap_or("unknown")),
            json!({ "pairing": pairing.as_ref().map_or("", |p| p.name.as_str()), "lane_id": lane_id, "ruling": "lane_closed", "backend": "lane-lifecycle", "reason": "dismissed by the user" }),
        )
    }
}

/// Writes the line of what a restore made of one lane.
type Line<'a> = &'a dyn Fn(&str, &str, Option<&str>, Option<&Value>) -> Result<(), String>;

/// What became of one record at a restore.
enum Brought {
    Back,
    /// Left for a later start.
    Later,
    Ended,
}

/// A restore that did not end leaves nothing half open: the lanes are let go of, and the next look starts over.
struct AgainOnPanic<'a>(&'a Controller);

impl Drop for AgainOnPanic<'_> {
    fn drop(&mut self) {
        if thread::panicking() {
            self.0.release();
        }
    }
}
