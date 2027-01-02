// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The lanes an app update meets, sorted the way the update prompt offers them
//! (`desktop/update_lanes.ts`), and what the update routes of `desktop/dev.ts` decide.
//!
//! - stuck: a working lane whose open tool call is judged likely stuck
//! - idle: nothing in flight (waiting for input, done or failed)
//! - working: starting, in a turn, or waiting on a person's approval, and not stuck
//!
//! Stuck and idle lanes are offered for stopping; a working one is never stopped by the prompt. A
//! lane that runs from the install folder keeps the installer from replacing those files.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use serde::Serialize;
use serde_json::{Number, Value};

use super::manager::LaneManager;
use super::view::{LaneStatus, LaneView};
use crate::turn_progress::LivenessState;

/// How the update prompt treats a lane.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
#[expect(clippy::exhaustive_enums, reason = "the TS union is closed")]
pub enum UpdateGroup {
    /// It is busy and is left alone.
    Working,
    /// Nothing in flight.
    Idle,
    /// Likely stuck.
    Stuck,
}

/// What the update reads of a lane; made from a [`LaneView`].
#[derive(Debug, Clone, Copy)]
#[expect(clippy::exhaustive_structs, reason = "the TS argument shape")]
pub struct LaneRow<'a> {
    /// The lane.
    pub id: &'a str,
    /// Its name.
    pub name: &'a str,
    /// Its light.
    pub status: LaneStatus,
    /// Its open call is judged likely stuck.
    pub stuck: bool,
    /// Where its held processes run from; `None` for a lane that is not held.
    pub held_runtime: Option<&'a str>,
    /// The last traffic or change of status, epoch ms.
    pub last_activity_at: i64,
}

impl<'a> From<&'a LaneView> for LaneRow<'a> {
    fn from(view: &'a LaneView) -> Self {
        Self {
            id: &view.id,
            name: &view.name,
            status: view.status,
            stuck: view
                .progress
                .as_ref()
                .is_some_and(|p| p.liveness.state == LivenessState::Stuck),
            held_runtime: view.held_runtime,
            last_activity_at: view.last_activity_at,
        }
    }
}

/// One lane as the update prompt lists it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
#[expect(clippy::exhaustive_structs, reason = "the TS shape")]
pub struct UpdateLane {
    /// The lane.
    pub id: String,
    /// Its name.
    pub name: String,
    /// Its status word.
    pub status: String,
    /// How the prompt treats it.
    pub group: UpdateGroup,
    /// A holder keeps it, so it outlives the app.
    pub held: bool,
    /// It runs from the install folder.
    pub blocks_install: bool,
    /// Epoch ms.
    pub last_activity_at: Number,
}

/// The engine's `update-check` answer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[expect(clippy::exhaustive_structs, reason = "the TS shape")]
pub struct UpdateCheck {
    /// Every lane that still runs something.
    pub lanes: Vec<UpdateLane>,
    /// Lanes in [`UpdateGroup::Working`].
    pub working: usize,
    /// Lanes in [`UpdateGroup::Idle`].
    pub idle: usize,
    /// Lanes in [`UpdateGroup::Stuck`].
    pub stuck: usize,
    /// Lanes that run from the install folder.
    pub blocking: usize,
}

impl UpdateCheck {
    fn counted(lanes: Vec<UpdateLane>) -> Self {
        let n = |group| lanes.iter().filter(|l| l.group == group).count();
        Self {
            working: n(UpdateGroup::Working),
            idle: n(UpdateGroup::Idle),
            stuck: n(UpdateGroup::Stuck),
            blocking: lanes.iter().filter(|l| l.blocks_install).count(),
            lanes,
        }
    }
}

/// The group of one lane.
pub fn lane_group(lane: LaneRow<'_>) -> UpdateGroup {
    match lane.status {
        LaneStatus::Working if lane.stuck => UpdateGroup::Stuck,
        LaneStatus::Starting | LaneStatus::Working | LaneStatus::NeedsApproval => {
            UpdateGroup::Working
        }
        LaneStatus::AwaitingInput | LaneStatus::Done | LaneStatus::Error | LaneStatus::Stopped => {
            UpdateGroup::Idle
        }
    }
}

/// Every lane that still runs something (a stopped lane runs nothing and is left out).
pub fn update_check<'a, L: Into<LaneRow<'a>>>(lanes: impl IntoIterator<Item = L>) -> UpdateCheck {
    UpdateCheck::counted(
        lanes
            .into_iter()
            .map(Into::into)
            .filter(|l| l.status != LaneStatus::Stopped)
            .map(|l| UpdateLane {
                id: l.id.to_owned(),
                name: l.name.to_owned(),
                status: l.status.as_str().to_owned(),
                group: lane_group(l),
                held: l.held_runtime.is_some(),
                blocks_install: l.held_runtime == Some("install"),
                last_activity_at: l.last_activity_at.into(),
            })
            .collect(),
    )
}

/// Lane names for the prompt: the first six, then how many more.
pub fn lane_names(lanes: &[&UpdateLane]) -> String {
    let shown: Vec<String> = lanes
        .iter()
        .take(6)
        .map(|l| format!("\"{}\"", l.name))
        .collect();
    let shown = shown.join(", ");
    match lanes.len().checked_sub(6) {
        Some(more) if more > 0 => format!("{shown} and {more} more"),
        _ => shown,
    }
}

/// One button of the update prompt.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[expect(clippy::exhaustive_structs, reason = "the TS shape")]
pub struct UpdateChoice {
    /// Its words.
    pub label: String,
    /// It stops the idle and stuck lanes first.
    pub stop: bool,
    /// It installs.
    pub install: bool,
}

/// What the app knows about the lanes when it builds the prompt.
#[derive(Debug, Clone, Copy)]
#[expect(clippy::exhaustive_enums, reason = "the TS union is closed")]
pub enum Lanes<'a> {
    /// There is no fleet to ask.
    NoFleet,
    /// The engine was asked and did not answer.
    Unavailable,
    /// Its answer.
    Known(&'a UpdateCheck),
}

/// The update prompt.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[expect(clippy::exhaustive_structs, reason = "the TS shape")]
pub struct UpdatePrompt {
    /// The text.
    pub detail: String,
    /// The buttons; the last one is "Later".
    pub choices: Vec<UpdateChoice>,
    /// The idle and stuck lanes a "Stop..." button stops.
    pub stop: Vec<String>,
}

/// The prompt for `version`. While a working lane runs from the install folder there is no restart
/// button; an idle or stuck one is installable only once stopped.
pub fn update_prompt(version: &str, fleet: Lanes<'_>) -> UpdatePrompt {
    let later = || UpdateChoice {
        label: "Later".into(),
        stop: false,
        install: false,
    };
    let known: &[UpdateLane] = match fleet {
        // Not knowing is not "no lanes": a held lane may still run from the install folder.
        Lanes::Unavailable => {
            return UpdatePrompt {
                detail: format!(
                    "LUCID could not check which agents are running, so {version} waits rather than install over an agent that may still be using these files. It is offered again at the next launch, or quit LUCID and start it again to install it now."
                ),
                choices: vec![later()],
                stop: Vec::new(),
            };
        }
        Lanes::NoFleet => &[],
        Lanes::Known(check) => &check.lanes,
    };
    if known.is_empty() {
        return UpdatePrompt {
            detail: "Restart to apply the update. Your session and credentials are kept.".into(),
            choices: vec![
                UpdateChoice {
                    label: "Restart now".into(),
                    stop: false,
                    install: true,
                },
                later(),
            ],
            stop: Vec::new(),
        };
    }
    let of = |group| -> Vec<&UpdateLane> { known.iter().filter(|l| l.group == group).collect() };
    let (stuck, idle, working) = (
        of(UpdateGroup::Stuck),
        of(UpdateGroup::Idle),
        of(UpdateGroup::Working),
    );
    let mut lines = described(version, &stuck, &idle, &working);
    let stop: Vec<String> = stuck.iter().chain(&idle).map(|l| l.id.clone()).collect();
    if !stop.is_empty() {
        lines.push(String::new());
        lines.push("Stopping keeps each agent's transcript; Respawn brings it back.".into());
    }
    let detail = lines.join("\n");
    let mut choices = Vec::new();
    if !working.iter().any(|l| l.blocks_install) {
        if !stop.is_empty() {
            let agents = if stop.len() == 1 { "agent" } else { "agents" };
            choices.push(UpdateChoice {
                label: format!("Stop {} idle or stuck {agents} and restart", stop.len()),
                stop: true,
                install: true,
            });
        }
        // Keeping every lane installs only when no idle or stuck one runs from the install folder.
        if !known.iter().any(|l| l.blocks_install) {
            let label = if stop.is_empty() {
                "Restart now"
            } else {
                "Restart and keep every agent"
            };
            choices.push(UpdateChoice {
                label: label.into(),
                stop: false,
                install: true,
            });
        }
    }
    choices.push(later());
    UpdatePrompt {
        detail,
        choices,
        stop,
    }
}

/// The prompt's lines about the lanes, one per kind.
fn described(
    version: &str,
    stuck: &[&UpdateLane],
    idle: &[&UpdateLane],
    working: &[&UpdateLane],
) -> Vec<String> {
    let pick = |keep: fn(&UpdateLane) -> bool| -> Vec<&UpdateLane> {
        working.iter().copied().filter(|l| keep(l)).collect()
    };
    let keeps = pick(|l| l.held && !l.blocks_install);
    let ends = pick(|l| !l.held);
    let blocks = pick(|l| l.blocks_install);
    let mut lines = Vec::new();
    if !stuck.is_empty() {
        lines.push(format!(
            "Look stuck ({}): {}.",
            stuck.len(),
            lane_names(stuck)
        ));
    }
    if !idle.is_empty() {
        lines.push(format!(
            "Idle, doing nothing ({}): {}.",
            idle.len(),
            lane_names(idle)
        ));
    }
    if !keeps.is_empty() {
        lines.push(format!(
            "Working ({}): {}. They keep running on the previous version; restart them later to pick up {version}.",
            keeps.len(),
            lane_names(&keeps)
        ));
    }
    if !ends.is_empty() {
        lines.push(format!(
            "Working, ends when the IDE restarts ({}): {}.",
            ends.len(),
            lane_names(&ends)
        ));
    }
    if !blocks.is_empty() {
        lines.push(format!(
            "Working from the install folder ({}): {}. The update cannot install while they run: let them finish or stop them, then restart.",
            blocks.len(),
            lane_names(&blocks)
        ));
    }
    lines
}

/// The engine's `update-check` answer as the app reads it, or `None` when it is not one. All or
/// nothing: one row or field that cannot be read makes the whole answer unreadable.
pub fn parse_update_check(answer: &Value) -> Option<UpdateCheck> {
    let lanes = answer
        .get("lanes")?
        .as_array()?
        .iter()
        .map(|raw| {
            let text = |key| raw.get(key)?.as_str();
            let flag = |key| raw.get(key)?.as_bool();
            let group = match text("group")? {
                "working" => UpdateGroup::Working,
                "idle" => UpdateGroup::Idle,
                "stuck" => UpdateGroup::Stuck,
                _ => return None,
            };
            Some(UpdateLane {
                id: text("id")?.to_owned(),
                name: first_units(text("name")?, 80).to_owned(),
                status: text("status")?.to_owned(),
                group,
                held: flag("held")?,
                blocks_install: flag("blocksInstall")?,
                last_activity_at: raw.get("lastActivityAt")?.as_number()?.clone(),
            })
        })
        .collect::<Option<Vec<_>>>()?;
    Some(UpdateCheck::counted(lanes))
}

/// The first `max` UTF-16 units of `text`, without half a character.
fn first_units(text: &str, max: usize) -> &str {
    let mut units = 0;
    for (at, c) in text.char_indices() {
        units += c.len_utf16();
        if units > max {
            return &text[..at];
        }
    }
    text
}

/// The engine as the app asks it before an install. `None`: it did not answer.
pub trait UpdateEngine {
    /// The lanes now.
    fn check(&self) -> Option<UpdateCheck>;
    /// Stops the chosen lanes that are still idle or stuck.
    fn stop(&self, lane_ids: &[String]) -> Option<StopOutcome>;
    /// Commits to or lifts an install; the starts from the install folder still in progress.
    #[expect(clippy::fn_params_excessive_bools, reason = "the route's `on`")]
    fn commit(&self, on: bool) -> Option<usize>;
}

/// What follows a click in the update prompt.
#[derive(Debug, Clone, PartialEq, Eq)]
#[expect(clippy::exhaustive_enums, reason = "the TS union is closed")]
pub enum InstallDecision {
    /// Install.
    Install,
    /// The update waits, for this reason; `None` for "Later".
    Waits(Option<String>),
}

/// Every install choice commits the install, stops the chosen lanes and reads the lanes one final
/// time. It installs only when that read succeeds and no lane runs, or is starting, from the
/// install folder; otherwise the commit is lifted. `engine` `None`: there is no fleet to ask.
pub fn decide_install(
    choice: Option<&UpdateChoice>,
    stop_ids: &[String],
    engine: Option<&dyn UpdateEngine>,
) -> InstallDecision {
    let Some(choice) = choice.filter(|c| c.install) else {
        return InstallDecision::Waits(None);
    };
    let Some(engine) = engine else {
        return InstallDecision::Install;
    };
    let refuse = |why: String| {
        let _ = engine.commit(false);
        InstallDecision::Waits(Some(why))
    };
    if choice.stop && !stop_ids.is_empty() {
        let _ = engine.stop(stop_ids);
    }
    let Some(pending) = engine.commit(true) else {
        return refuse("LUCID could not keep new agents from starting from the install folder. It is offered again at the next launch.".into());
    };
    if pending > 0 {
        let who = if pending == 1 {
            "An agent is".to_owned()
        } else {
            format!("{pending} agents are")
        };
        return refuse(format!(
            "{who} starting from the install folder. It is offered again at the next launch."
        ));
    }
    let Some(last) = engine.check() else {
        return refuse("LUCID could not check the agents right before installing. It is offered again at the next launch.".into());
    };
    let blocking: Vec<&UpdateLane> = last.lanes.iter().filter(|l| l.blocks_install).collect();
    if blocking.is_empty() {
        return InstallDecision::Install;
    }
    let run = if blocking.len() == 1 { "runs" } else { "run" };
    refuse(format!(
        "{} still {run} from the install folder. It is offered again at the next launch.",
        lane_names(&blocking)
    ))
}

/// A lane that was asked to stop and was not.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[expect(clippy::exhaustive_structs, reason = "the TS shape")]
pub struct Kept {
    /// The lane.
    pub id: String,
    /// Why, in words.
    pub why: &'static str,
}

/// What `stop-for-update` did.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[expect(clippy::exhaustive_structs, reason = "the TS shape")]
pub struct StopOutcome {
    /// The lanes it stopped.
    pub stopped: Vec<String>,
    /// The lanes it left.
    pub kept: Vec<Kept>,
}

/// The lane ids of a `stop-for-update` body: its strings, at most 200.
pub fn stop_ids(body: &Value) -> Vec<String> {
    body.get("laneIds")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .take(200)
        .map(str::to_owned)
        .collect()
}

/// Stops the lanes in `ids` that are idle or stuck now: one that started working since the prompt
/// was shown is kept, as is one that is gone.
pub fn stop_for_update<'a, L: Into<LaneRow<'a>>>(
    ids: &[String],
    lanes: impl IntoIterator<Item = L>,
    mut stop: impl FnMut(&str) -> bool,
) -> StopOutcome {
    let lanes: Vec<LaneRow<'a>> = lanes.into_iter().map(Into::into).collect();
    let mut out = StopOutcome::default();
    for id in ids {
        let why = match lanes.iter().find(|l| l.id == id.as_str()) {
            None => "not running",
            Some(l) if l.status == LaneStatus::Stopped => "not running",
            Some(l) if lane_group(*l) == UpdateGroup::Working => "it started working",
            Some(_) if stop(id) => {
                out.stopped.push(id.clone());
                continue;
            }
            Some(_) => "the fleet did not stop it",
        };
        out.kept.push(Kept {
            id: id.clone(),
            why,
        });
    }
    out
}

/// [`stop_for_update`] over the manager's lanes, with the fleet's own stop (transcript kept,
/// Respawn allowed). Blocks as [`LaneManager::stop`] does.
pub fn stop_lanes_for_update(manager: &LaneManager, ids: &[String]) -> StopOutcome {
    let lanes = manager.lane_views();
    stop_for_update(ids, &lanes, |id| manager.stop(id))
}

/// The install commit of `commit-install` (`commitInstall` of `desktop/lane_holder.ts`): once
/// committed, no held lane starts from the install folder. Whoever starts one there holds the
/// [`InstallStart`] of [`InstallGate::start`] until the start is over.
#[derive(Debug, Default)]
pub struct InstallGate {
    committed: AtomicBool,
    starting: AtomicUsize,
}

impl InstallGate {
    /// Commits to (`on`) or lifts an install. Returns the starts from the install folder still in
    /// progress: they are not yet in the lane list, so the install waits while there is any.
    #[expect(clippy::fn_params_excessive_bools, reason = "the route's `on`")]
    pub fn commit(&self, on: bool) -> usize {
        self.committed.store(on, Ordering::SeqCst);
        self.starting.load(Ordering::SeqCst)
    }

    /// Counts a start from the install folder; `None` while an install is committed.
    pub fn start(&self) -> Option<InstallStart<'_>> {
        // Counted before the look, so a commit in between sees this start or refuses it.
        self.starting.fetch_add(1, Ordering::SeqCst);
        let start = InstallStart(self);
        (!self.committed.load(Ordering::SeqCst)).then_some(start)
    }
}

/// A start from the install folder in progress.
#[derive(Debug)]
pub struct InstallStart<'a>(&'a InstallGate);

impl Drop for InstallStart<'_> {
    fn drop(&mut self) {
        self.0.starting.fetch_sub(1, Ordering::SeqCst);
    }
}
