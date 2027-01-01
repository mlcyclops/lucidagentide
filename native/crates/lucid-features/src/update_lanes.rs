// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The lanes an app update meets (`desktop/update_lanes.ts`, ADR-0574): what the engine's answer says, what the
//! update prompt offers, and whether a click may install.
//!
//! Stuck and idle lanes are offered for stopping. A working lane is never stopped by the prompt. A lane that runs
//! from the install folder (`blocks_install`) keeps the installer from replacing those files while it runs, so
//! nothing installs over it. The engine sorts the lanes and stops them; this side only reads its answers.

use serde_json::Value;

/// How the engine sorted a lane for the update.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum LaneGroup {
    /// Starting, in a turn, or waiting on a person's approval.
    Working,
    /// Nothing in flight.
    Idle,
    /// The stall detector flags the lane.
    Stuck,
}

/// One lane that still runs something.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct UpdateLane {
    /// The fleet's id for the lane.
    pub id: String,
    /// The name shown in the prompt.
    pub name: String,
    /// Working, idle or stuck.
    pub group: LaneGroup,
    /// Kept by a holder, so it outlives the app (false: it ends when the app closes).
    pub held: bool,
    /// It runs from the install folder, so the update cannot install while it runs.
    pub blocks_install: bool,
}

/// The lanes the engine reported.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct UpdateCheck {
    /// Every lane that still runs something.
    pub lanes: Vec<UpdateLane>,
}

/// The `data` of GET /api/fleet/update-check, or `None` when it is not one. All or nothing: one row or required
/// field that cannot be read makes the whole answer unreadable. Skipping the row, or reading a missing
/// `blocksInstall` as false, could install over a lane that still runs from the install folder.
#[must_use]
pub fn parse_update_check(data: &Value) -> Option<UpdateCheck> {
    let rows = data.get("lanes")?.as_array()?;
    let lanes = rows.iter().map(parse_lane).collect::<Option<_>>()?;
    Some(UpdateCheck { lanes })
}

fn parse_lane(row: &Value) -> Option<UpdateLane> {
    let text = |key| row.get(key).and_then(Value::as_str);
    let flag = |key| row.get(key).and_then(Value::as_bool);
    let group = match text("group")? {
        "working" => LaneGroup::Working,
        "idle" => LaneGroup::Idle,
        "stuck" => LaneGroup::Stuck,
        _ => return None,
    };
    // Not kept, but an answer without them is not the engine's.
    text("status")?;
    row.get("lastActivityAt")?.as_f64()?;
    Some(UpdateLane {
        id: text("id")?.to_owned(),
        name: cut_name(text("name")?),
        group,
        held: flag("held")?,
        blocks_install: flag("blocksInstall")?,
    })
}

/// The first 80 UTF-16 units of `name`, never half a surrogate pair.
fn cut_name(name: &str) -> String {
    let mut units = 0;
    name.chars()
        .take_while(|c| {
            units += c.len_utf16();
            units <= 80
        })
        .collect()
}

/// Lane names for the prompt: the first six, then how many more.
#[must_use]
pub fn lane_names(lanes: &[&UpdateLane]) -> String {
    let shown = lanes
        .iter()
        .take(6)
        .map(|l| format!("\"{}\"", l.name))
        .collect::<Vec<_>>()
        .join(", ");
    match lanes.len().checked_sub(6) {
        Some(more @ 1..) => format!("{shown} and {more} more"),
        _ => shown,
    }
}

/// What one button of the update prompt does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Action {
    /// Nothing is installed now.
    Later,
    /// Install, keeping every lane.
    Restart,
    /// Stop the idle and stuck lanes, then install.
    StopAndRestart,
}

/// One button of the update prompt.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Choice {
    /// The button's text.
    pub label: String,
    /// What a click does.
    pub action: Action,
}

/// The update prompt.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Prompt {
    /// The text above the buttons.
    pub detail: String,
    /// The buttons; the last one is "Later".
    pub choices: Vec<Choice>,
    /// The ids of the idle and stuck lanes "Stop..." stops.
    pub stop: Vec<String>,
}

fn choice(label: impl Into<String>, action: Action) -> Choice {
    Choice {
        label: label.into(),
        action,
    }
}

/// The update prompt for `check`. `None`: the lanes could not be read ("unavailable" in TS), so only "Later" is
/// offered: a held lane may still run from the install folder. An empty check is "no lanes". While a working lane
/// runs from the install folder there is no restart button at all; an idle or stuck one is installable only once
/// stopped.
#[must_use]
pub fn update_prompt(version: &str, check: Option<&UpdateCheck>) -> Prompt {
    let later = choice("Later", Action::Later);
    let Some(check) = check else {
        return Prompt {
            detail: format!(
                "LUCID could not check which agents are running, so {version} waits rather than install over an agent that may still be using these files. It is offered again at the next launch, or quit LUCID and start it again to install it now."
            ),
            choices: vec![later],
            stop: Vec::new(),
        };
    };
    if check.lanes.is_empty() {
        return Prompt {
            detail: "Restart to apply the update. Your session and credentials are kept."
                .to_owned(),
            choices: vec![choice("Restart now", Action::Restart), later],
            stop: Vec::new(),
        };
    }
    let pick = |keep: fn(&UpdateLane) -> bool| -> Vec<&UpdateLane> {
        check.lanes.iter().filter(|l| keep(l)).collect()
    };
    let stuck = pick(|l| l.group == LaneGroup::Stuck);
    let idle = pick(|l| l.group == LaneGroup::Idle);
    let keeps = pick(|l| l.group == LaneGroup::Working && l.held && !l.blocks_install);
    let ends = pick(|l| l.group == LaneGroup::Working && !l.held);
    let blocks = pick(|l| l.group == LaneGroup::Working && l.blocks_install);
    let mut lines = Vec::new();
    let mut line = |lanes: &[&UpdateLane], head: &str, tail: &str| {
        if !lanes.is_empty() {
            lines.push(format!(
                "{head} ({}): {}.{tail}",
                lanes.len(),
                lane_names(lanes)
            ));
        }
    };
    line(&stuck, "Look stuck", "");
    line(&idle, "Idle, doing nothing", "");
    line(
        &keeps,
        "Working",
        &format!(
            " They keep running on the previous version; restart them later to pick up {version}."
        ),
    );
    line(&ends, "Working, ends when the IDE restarts", "");
    line(
        &blocks,
        "Working from the install folder",
        " The update cannot install while they run: let them finish or stop them, then restart.",
    );
    let stop: Vec<String> = stuck.iter().chain(&idle).map(|l| l.id.clone()).collect();
    if !stop.is_empty() {
        lines.push(String::new());
        lines.push("Stopping keeps each agent's transcript; Respawn brings it back.".to_owned());
    }
    let detail = lines.join("\n");
    let mut choices = Vec::new();
    if blocks.is_empty() {
        if !stop.is_empty() {
            let agents = if stop.len() == 1 { "agent" } else { "agents" };
            choices.push(choice(
                format!("Stop {} idle or stuck {agents} and restart", stop.len()),
                Action::StopAndRestart,
            ));
        }
        // Keeping every lane installs only when none of the idle or stuck ones runs from the install folder.
        if !check.lanes.iter().any(|l| l.blocks_install) {
            let label = if stop.is_empty() {
                "Restart now"
            } else {
                "Restart and keep every agent"
            };
            choices.push(choice(label, Action::Restart));
        }
    }
    choices.push(later);
    Prompt {
        detail,
        choices,
        stop,
    }
}

/// The engine's routes. `None` from a method: the engine did not answer.
pub trait LaneDeps {
    /// The lanes as they are now.
    fn check(&mut self) -> Option<UpdateCheck>;
    /// Stop those of `ids` that are still idle or stuck.
    fn stop(&mut self, ids: &[String]);
    /// commit-install on:true; the number of starts from the install folder still in progress.
    fn commit(&mut self) -> Option<u64>;
    /// commit-install on:false.
    fn release(&mut self);
}

/// What follows a click in the update prompt.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum Decision {
    /// Install now.
    Install,
    /// "Later": nothing happens.
    Stay,
    /// The update waits, for the reason to show in the "Update waits" dialog.
    Waits(String),
}

/// What follows `action`. Every install choice ends the same way: the install is committed (no new held lane starts
/// from the install folder), the chosen lanes are stopped, and the lanes are read one final time. It installs only
/// when that read succeeds and no lane runs, or is starting, from the install folder; otherwise the commit is lifted.
pub fn decide_install(action: Action, stop: &[String], lanes: &mut impl LaneDeps) -> Decision {
    match action {
        Action::Later => return Decision::Stay,
        Action::StopAndRestart if !stop.is_empty() => lanes.stop(stop),
        Action::Restart | Action::StopAndRestart => {}
    }
    match why_wait(lanes) {
        None => Decision::Install,
        Some(why) => {
            lanes.release();
            Decision::Waits(why)
        }
    }
}

/// Commits the install and reads the lanes; the reason the update has to wait, if there is one.
fn why_wait(lanes: &mut impl LaneDeps) -> Option<String> {
    let Some(pending) = lanes.commit() else {
        return Some("LUCID could not keep new agents from starting from the install folder. It is offered again at the next launch.".to_owned());
    };
    if pending > 0 {
        let agents = if pending == 1 {
            "An agent is".to_owned()
        } else {
            format!("{pending} agents are")
        };
        return Some(format!(
            "{agents} starting from the install folder. It is offered again at the next launch."
        ));
    }
    let Some(last) = lanes.check() else {
        return Some("LUCID could not check the agents right before installing. It is offered again at the next launch.".to_owned());
    };
    let blocking: Vec<&UpdateLane> = last.lanes.iter().filter(|l| l.blocks_install).collect();
    if blocking.is_empty() {
        return None;
    }
    let run = if blocking.len() == 1 { "runs" } else { "run" };
    Some(format!(
        "{} still {run} from the install folder. It is offered again at the next launch.",
        lane_names(&blocking)
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn lane(id: &str, group: LaneGroup) -> UpdateLane {
        UpdateLane {
            id: id.to_owned(),
            name: id.to_owned(),
            group,
            held: true,
            blocks_install: false,
        }
    }

    fn from_install(id: &str, group: LaneGroup) -> UpdateLane {
        UpdateLane {
            blocks_install: true,
            ..lane(id, group)
        }
    }

    fn check(lanes: &[UpdateLane]) -> UpdateCheck {
        UpdateCheck {
            lanes: lanes.to_vec(),
        }
    }

    fn prompt(lanes: &[UpdateLane]) -> Prompt {
        update_prompt("2.6.0", Some(&check(lanes)))
    }

    fn labels(p: &Prompt) -> Vec<&str> {
        p.choices.iter().map(|c| c.label.as_str()).collect()
    }

    fn row() -> Value {
        json!({"id": "a", "name": "a", "status": "working", "group": "working", "held": true, "blocksInstall": false, "lastActivityAt": 2})
    }

    #[test]
    fn an_engine_row_reads_into_its_fields() {
        let mut stuck = row();
        stuck["id"] = json!("s");
        stuck["group"] = json!("stuck");
        stuck["held"] = json!(false);
        stuck["blocksInstall"] = json!(true);
        let read = parse_update_check(&json!({"lanes": [row(), stuck]})).expect("readable");
        assert_eq!(
            read.lanes,
            [
                lane("a", LaneGroup::Working),
                UpdateLane {
                    id: "s".to_owned(),
                    name: "a".to_owned(),
                    group: LaneGroup::Stuck,
                    held: false,
                    blocks_install: true,
                },
            ]
        );
    }

    #[test]
    fn one_malformed_row_makes_the_whole_answer_unreadable() {
        let mut bad_rows = vec![json!(null), json!("row"), json!(7), json!([])];
        for field in [
            "id",
            "name",
            "status",
            "group",
            "held",
            "blocksInstall",
            "lastActivityAt",
        ] {
            let mut missing = row();
            missing.as_object_mut().expect("an object").remove(field);
            bad_rows.push(missing);
        }
        for (field, value) in [
            ("group", json!("busy")),
            ("blocksInstall", json!("true")),
            ("blocksInstall", json!(1)),
            ("held", json!("false")),
            ("held", json!(null)),
            ("lastActivityAt", json!("2")),
        ] {
            let mut wrong = row();
            wrong[field] = value;
            bad_rows.push(wrong);
        }
        for bad in bad_rows {
            let data = json!({"lanes": [row(), bad, row()]});
            assert_eq!(parse_update_check(&data), None, "{data}");
        }
        assert_eq!(parse_update_check(&json!({"lanes": "nope"})), None);
        assert_eq!(parse_update_check(&json!(null)), None);
    }

    #[test]
    fn a_long_name_is_cut_without_half_a_character() {
        let mut long = row();
        long["name"] = json!(format!("{}\u{1F600}tail", "n".repeat(79)));
        let read = parse_update_check(&json!({"lanes": [long]})).expect("readable");
        assert_eq!(read.lanes[0].name, "n".repeat(79));
    }

    #[test]
    fn more_than_six_names_are_counted() {
        let lanes: Vec<UpdateLane> = (1..=8)
            .map(|i| lane(&i.to_string(), LaneGroup::Idle))
            .collect();
        let refs: Vec<&UpdateLane> = lanes.iter().collect();
        assert_eq!(lane_names(&refs[..6]), r#""1", "2", "3", "4", "5", "6""#);
        assert_eq!(
            lane_names(&refs),
            r#""1", "2", "3", "4", "5", "6" and 2 more"#
        );
    }

    #[test]
    fn no_lanes_offers_restart_and_unreadable_lanes_only_later() {
        assert_eq!(labels(&prompt(&[])), ["Restart now", "Later"]);
        let p = update_prompt("2.6.0", None);
        assert_eq!(p.choices, [choice("Later", Action::Later)]);
        assert_eq!(p.stop, [""; 0]);
        assert!(p.detail.contains("could not check"));
    }

    #[test]
    fn idle_and_stuck_are_offered_for_stopping_and_working_ones_keep_running() {
        let p = prompt(&[
            lane("idle1", LaneGroup::Idle),
            lane("stuck1", LaneGroup::Stuck),
            lane("busy", LaneGroup::Working),
        ]);
        assert_eq!(p.stop, ["stuck1", "idle1"]);
        assert_eq!(
            p.choices,
            [
                choice(
                    "Stop 2 idle or stuck agents and restart",
                    Action::StopAndRestart
                ),
                choice("Restart and keep every agent", Action::Restart),
                choice("Later", Action::Later),
            ]
        );
        assert_eq!(
            p.detail,
            "Look stuck (1): \"stuck1\".\nIdle, doing nothing (1): \"idle1\".\nWorking (1): \"busy\". They keep running on the previous version; restart them later to pick up 2.6.0.\n\nStopping keeps each agent's transcript; Respawn brings it back."
        );
    }

    #[test]
    fn a_working_lane_that_ends_with_the_ide_is_called_out_and_never_stopped() {
        let child = UpdateLane {
            held: false,
            ..lane("child", LaneGroup::Working)
        };
        let p = prompt(&[lane("held", LaneGroup::Working), child]);
        assert_eq!(labels(&p), ["Restart now", "Later"]);
        assert_eq!(p.stop, [""; 0]);
        assert!(
            p.detail
                .contains("Working, ends when the IDE restarts (1): \"child\".")
        );
    }

    #[test]
    fn the_install_folder_leaves_only_later_or_stop_and_restart() {
        let p = prompt(&[
            from_install("old", LaneGroup::Working),
            lane("idle1", LaneGroup::Idle),
        ]);
        assert_eq!(labels(&p), ["Later"]);
        let p = prompt(&[from_install("old", LaneGroup::Idle)]);
        assert_eq!(
            labels(&p),
            ["Stop 1 idle or stuck agent and restart", "Later"]
        );
    }

    /// The engine as the updater sees it.
    struct Engine {
        last: Option<UpdateCheck>,
        pending: Option<u64>,
        calls: Vec<String>,
    }

    impl Engine {
        fn new(last: Option<UpdateCheck>, pending: Option<u64>) -> Self {
            Self {
                last,
                pending,
                calls: Vec::new(),
            }
        }
    }

    impl LaneDeps for Engine {
        fn check(&mut self) -> Option<UpdateCheck> {
            self.calls.push("check".to_owned());
            self.last.clone()
        }
        fn stop(&mut self, ids: &[String]) {
            self.calls.push(format!("stop {}", ids.join(",")));
        }
        fn commit(&mut self) -> Option<u64> {
            self.calls.push("commit".to_owned());
            self.pending
        }
        fn release(&mut self) {
            self.calls.push("release".to_owned());
        }
    }

    #[test]
    fn every_install_choice_commits_then_checks_then_installs() {
        let stop = ["a".to_owned()];
        for (action, calls) in [
            (Action::Restart, vec!["commit", "check"]),
            (Action::StopAndRestart, vec!["stop a", "commit", "check"]),
        ] {
            let mut e = Engine::new(Some(check(&[])), Some(0));
            assert_eq!(decide_install(action, &stop, &mut e), Decision::Install);
            assert_eq!(e.calls, calls);
        }
    }

    #[test]
    fn a_lane_from_the_install_folder_at_the_last_read_stops_the_install() {
        let late = from_install("late", LaneGroup::Working);
        for (lanes, why) in [
            (
                vec![late.clone()],
                "\"late\" still runs from the install folder. It is offered again at the next launch.",
            ),
            (
                vec![late, from_install("too", LaneGroup::Idle)],
                "\"late\", \"too\" still run from the install folder. It is offered again at the next launch.",
            ),
        ] {
            let mut e = Engine::new(Some(check(&lanes)), Some(0));
            assert_eq!(
                decide_install(Action::Restart, &[], &mut e),
                Decision::Waits(why.to_owned())
            );
            assert_eq!(e.calls, ["commit", "check", "release"]);
        }
    }

    #[test]
    fn a_silent_engine_or_a_starting_lane_makes_the_update_wait() {
        let empty = Some(check(&[]));
        for (last, pending, why, calls) in [
            (
                None,
                Some(0),
                "LUCID could not check the agents right before installing.",
                vec!["commit", "check", "release"],
            ),
            (
                empty.clone(),
                None,
                "LUCID could not keep new agents from starting from the install folder.",
                vec!["commit", "release"],
            ),
            (
                empty.clone(),
                Some(1),
                "An agent is starting from the install folder.",
                vec!["commit", "release"],
            ),
            (
                empty,
                Some(2),
                "2 agents are starting from the install folder.",
                vec!["commit", "release"],
            ),
        ] {
            let mut e = Engine::new(last, pending);
            assert_eq!(
                decide_install(Action::Restart, &[], &mut e),
                Decision::Waits(format!("{why} It is offered again at the next launch."))
            );
            assert_eq!(e.calls, calls);
        }
    }

    #[test]
    fn later_asks_the_engine_nothing() {
        let mut e = Engine::new(None, None);
        assert_eq!(decide_install(Action::Later, &[], &mut e), Decision::Stay);
        assert_eq!(e.calls, [""; 0]);
    }
}
